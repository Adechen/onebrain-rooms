use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use derivative::Derivative;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use workspace_utils::msg_store::MsgStore;

use super::acp::{
    AcpAccessMode, AcpAgentHarness, AcpApprovalMode, AcpApprovalPolicy, AcpAuthSelection,
    AcpCapabilityProbe, AcpClientServicePolicy, AcpExecutionOptions, AcpResumePolicy,
    mcp::{AcpMcpPolicy, load_prepared_acp_mcp_config, prepare_acp_mcp_for_run},
};
use crate::{
    approvals::ExecutorApprovalService,
    command::{
        CmdOverrides, CommandBuildError, CommandBuilder, apply_overrides, command_is_available,
    },
    env::ExecutionEnv,
    executors::{
        AcpModelFallback, AcpProbeAuthState, AcpProbeInterpretation, AppendPrompt,
        AvailabilityInfo, ExecutorError, ExecutorPrompt, SpawnedChild, StandardCodingAgentExecutor,
    },
    mcp_config::MemberMcpConfig,
    mcp_run::{McpRunContext, PreparedMcpRun},
};

#[derive(Derivative, Clone, Default, Serialize, Deserialize, TS, JsonSchema)]
#[derivative(Debug, PartialEq)]
pub struct Omp {
    #[serde(default)]
    pub append_prompt: AppendPrompt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Model to use, as advertised by Oh My Pi (e.g., anthropic/claude-sonnet-4-6, openai/gpt-5.2, or local model id)"
    )]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Thinking effort level (off, minimal, low, medium, high, xhigh, max, auto)"
    )]
    pub thinking_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp: Option<AcpExecutionOptions>,
    #[serde(flatten)]
    pub cmd: CmdOverrides,
    #[serde(skip)]
    #[ts(skip)]
    #[derivative(Debug = "ignore", PartialEq = "ignore")]
    pub acp_mcp_policy: AcpMcpPolicy,
    #[serde(skip)]
    #[ts(skip)]
    #[derivative(Debug = "ignore", PartialEq = "ignore")]
    pub approvals: Option<Arc<dyn ExecutorApprovalService>>,
}

impl Omp {
    const BASE_COMMAND: &'static str = "omp";
    const AUTH_ENV_VARS: &'static [&'static str] = &[
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "OPENROUTER_API_KEY",
        "XAI_API_KEY",
        "DEEPSEEK_API_KEY",
        "MISTRAL_API_KEY",
        "GROQ_API_KEY",
        "AWS_PROFILE",
        "GOOGLE_CLOUD_PROJECT",
        "OPENCODE_API_KEY",
        "CURSOR_ACCESS_TOKEN",
    ];
    fn is_executable_file(path: &Path) -> bool {
        if !path.is_file() {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(path)
                .map(|meta| meta.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        }
        #[cfg(not(unix))]
        {
            true
        }
    }

    fn quote_executable_path(path: &Path) -> String {
        let raw = path.to_string_lossy();
        #[cfg(windows)]
        {
            if raw.chars().any(char::is_whitespace) {
                format!("\"{}\"", raw.replace('"', "\\\""))
            } else {
                raw.into_owned()
            }
        }
        #[cfg(not(windows))]
        {
            shlex::try_quote(&raw)
                .map(std::borrow::Cow::into_owned)
                .unwrap_or_else(|_| raw.into_owned())
        }
    }

    fn fallback_binary_in(home: Option<&Path>) -> Option<PathBuf> {
        let home = home?;
        #[cfg(windows)]
        let binary_name = "omp.exe";
        #[cfg(not(windows))]
        let binary_name = Self::BASE_COMMAND;

        [
            home.join(".local").join("bin").join(binary_name),
            home.join(".bun").join("bin").join(binary_name),
        ]
        .into_iter()
        .find(|path| Self::is_executable_file(path))
    }

    fn effective_base_command_with_availability(
        &self,
        base_available: bool,
        home: Option<&Path>,
    ) -> String {
        if self.cmd.base_command_override.is_none()
            && !base_available
            && let Some(fallback) = Self::fallback_binary_in(home)
        {
            return Self::quote_executable_path(&fallback);
        }
        Self::BASE_COMMAND.to_string()
    }

    pub fn effective_base_command(&self) -> String {
        self.effective_base_command_with_availability(
            command_is_available(Self::BASE_COMMAND, &self.cmd),
            dirs::home_dir().as_deref(),
        )
    }

    fn approval_cli_flag(&self) -> &'static str {
        match self.acp.as_ref().and_then(|options| options.approval_mode) {
            Some(AcpApprovalMode::AutoAllow) => "--auto-approve",
            Some(AcpApprovalMode::Ask) | Some(AcpApprovalMode::AutoReject) | None => {
                "--approval-mode=always-ask"
            }
        }
    }

    fn build_command_builder_in(
        &self,
        base_available: bool,
        home: Option<&Path>,
    ) -> Result<CommandBuilder, CommandBuildError> {
        let builder = CommandBuilder::new(
            self.effective_base_command_with_availability(base_available, home),
        )
        .extend_params(["--mode=acp", self.approval_cli_flag()]);
        apply_overrides(builder, &self.cmd)
    }

    fn build_command_builder(&self) -> Result<CommandBuilder, CommandBuildError> {
        self.build_command_builder_in(
            command_is_available(Self::BASE_COMMAND, &self.cmd),
            dirs::home_dir().as_deref(),
        )
    }

    fn agent_dir_in(env: &ExecutionEnv, home: Option<&Path>) -> Option<PathBuf> {
        if let Some(dir) = env
            .get("PI_CODING_AGENT_DIR")
            .map(String::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return Some(PathBuf::from(dir));
        }
        home.map(|dir| dir.join(".omp").join("agent"))
    }

    fn provider_entry_is_configured(provider: &serde_json::Value) -> bool {
        let Some(obj) = provider.as_object() else {
            return false;
        };
        let has_models = obj
            .get("models")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|models| !models.is_empty());
        let has_base_url = obj
            .get("baseUrl")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .is_some_and(|value| !value.is_empty());
        let has_api_key = obj
            .get("apiKey")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .is_some_and(|value| !value.is_empty());
        has_models || has_base_url || has_api_key
    }

    fn has_configured_provider(value: &serde_json::Value) -> bool {
        value
            .get("providers")
            .and_then(serde_json::Value::as_object)
            .is_some_and(|providers| providers.values().any(Self::provider_entry_is_configured))
    }

    fn models_json_has_provider(path: &Path) -> bool {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return false;
        };
        serde_json::from_str::<serde_json::Value>(&raw)
            .map(|value| Self::has_configured_provider(&value))
            .unwrap_or(false)
    }

    fn models_yml_has_provider(path: &Path) -> bool {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return false;
        };
        serde_yaml::from_str::<serde_yaml::Value>(&raw)
            .ok()
            .and_then(|value| serde_json::to_value(value).ok())
            .map(|value| Self::has_configured_provider(&value))
            .unwrap_or(false)
    }

    fn cli_auth_detected_in(env: &ExecutionEnv, home: Option<&Path>) -> bool {
        let Some(agent_dir) = Self::agent_dir_in(env, home) else {
            return false;
        };
        Self::models_json_has_provider(&agent_dir.join("models.json"))
            || Self::models_yml_has_provider(&agent_dir.join("models.yml"))
    }

    fn is_authenticated_in(&self, env: &ExecutionEnv, home: Option<&Path>) -> bool {
        let env = env.clone().with_profile(&self.cmd);
        self.authentication_detected(
            &env,
            Self::AUTH_ENV_VARS,
            Self::cli_auth_detected_in(&env, home),
        )
    }

    fn interpret_acp_probe_in(
        &self,
        probe: &AcpCapabilityProbe,
        env: &ExecutionEnv,
        home: Option<&Path>,
    ) -> AcpProbeInterpretation {
        let models = probe.model_ids();
        let has_discovered_models = models.as_ref().is_some_and(|ids| !ids.is_empty());
        AcpProbeInterpretation {
            models,
            auth_state: Some(
                if probe.auth_methods.is_empty()
                    || has_discovered_models
                    || self.is_authenticated_in(env, home)
                {
                    AcpProbeAuthState::Authenticated
                } else {
                    AcpProbeAuthState::Unauthenticated
                },
            ),
            model_fallback: self.acp_model_fallback(),
        }
    }

    async fn acp_harness(&self, env: &ExecutionEnv) -> Result<AcpAgentHarness, ExecutorError> {
        let options = self.acp.clone().unwrap_or_default();
        let approval_policy = match options.approval_mode.unwrap_or_default() {
            AcpApprovalMode::Ask => AcpApprovalPolicy::Ask,
            AcpApprovalMode::AutoAllow => AcpApprovalPolicy::AutoAllow,
            AcpApprovalMode::AutoReject => AcpApprovalPolicy::AutoReject,
        };
        let additional_directories = options
            .validated_directories()
            .await
            .map_err(ExecutorError::Io)?;
        let full_access = options.access_mode.unwrap_or_default() == AcpAccessMode::FullAccess;
        let mut harness = AcpAgentHarness::new()
            .with_approval_policy(approval_policy)
            .with_resume_policy(AcpResumePolicy::RefusalMeansInvalidSession)
            .with_additional_directories(additional_directories)
            .with_client_services(AcpClientServicePolicy {
                read_text_file: true,
                write_text_file: true,
                terminal: true,
                full_access,
                ..AcpClientServicePolicy::default()
            });
        if let Some(AcpAuthSelection::MethodId { method_id }) = options.auth {
            harness = harness.with_auth_method_id(method_id);
        }
        let config_overrides = options.config_overrides.as_deref().unwrap_or_default();
        let has_model_override = config_overrides.iter().any(|selection| {
            selection.category_snapshot.as_deref() == Some("model")
                || selection.option_id.eq_ignore_ascii_case("model")
        });
        if let Some(model) = self
            .model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .filter(|_| !has_model_override)
        {
            harness = harness.with_model(model);
        }
        let has_thought_override = config_overrides.iter().any(|selection| {
            matches!(
                selection.category_snapshot.as_deref(),
                Some("thought_level" | "reasoning_effort")
            ) || selection.option_id.eq_ignore_ascii_case("thinking")
                || selection.option_id.eq_ignore_ascii_case("thought_level")
                || selection.option_id.eq_ignore_ascii_case("reasoning_effort")
        });
        if let Some(effort) = self
            .thinking_effort
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .filter(|_| !has_thought_override)
        {
            harness = harness.with_native_thought_level_fallback(effort);
        }
        for selection in config_overrides {
            harness = harness.with_config_override(selection);
        }
        let effective = load_prepared_acp_mcp_config(env).await?;
        tracing::debug!(
            server_count = effective.servers.len(),
            config_hash = %effective.config_hash,
            "resolved effective OMP ACP MCP configuration"
        );
        Ok(harness.with_mcp_servers(effective.servers))
    }
}

#[async_trait]
impl StandardCodingAgentExecutor for Omp {
    async fn prepare_mcp_for_run(
        &mut self,
        canonical: &MemberMcpConfig,
        context: &McpRunContext,
        env: &mut ExecutionEnv,
    ) -> Result<PreparedMcpRun, ExecutorError> {
        prepare_acp_mcp_for_run(canonical, context, env, &mut self.cmd, "omp-acp-mcp")
    }

    fn overlay_acp_execution_options(&mut self, higher_priority: &AcpExecutionOptions) {
        let inherited = self.acp.clone().unwrap_or_default();
        self.acp = Some(inherited.overlay(higher_priority));
    }

    fn acp_full_access_enabled(&self) -> bool {
        self.acp
            .as_ref()
            .and_then(|options| options.access_mode)
            .unwrap_or_default()
            == AcpAccessMode::FullAccess
    }

    fn acp_model_fallback(&self) -> AcpModelFallback {
        AcpModelFallback::Allowed
    }

    fn interpret_acp_probe(&self, probe: &AcpCapabilityProbe) -> AcpProbeInterpretation {
        self.interpret_acp_probe_in(
            probe,
            &ExecutionEnv::new(Default::default(), false, String::new()),
            dirs::home_dir().as_deref(),
        )
    }

    fn is_authenticated(&self, env: &ExecutionEnv) -> bool {
        self.is_authenticated_in(env, dirs::home_dir().as_deref())
    }

    fn use_approvals(&mut self, approvals: Arc<dyn ExecutorApprovalService>) {
        self.approvals = Some(approvals);
    }

    async fn probe_acp(
        &self,
        current_dir: &Path,
        env: &ExecutionEnv,
        auth_method_id: Option<&str>,
    ) -> Result<Option<AcpCapabilityProbe>, ExecutorError> {
        let configured_auth_method_id = self.acp.as_ref().and_then(|options| match &options.auth {
            Some(AcpAuthSelection::MethodId { method_id }) => Some(method_id.clone()),
            _ => None,
        });
        let command = apply_overrides(
            CommandBuilder::new(self.effective_base_command())
                .extend_params(["--mode=acp", "--no-session"]),
            &self.cmd,
        )?
        .build_initial()?;
        Ok(Some(
            super::acp::runtime::probe_acp_command(
                command,
                current_dir,
                env,
                &self.cmd,
                auth_method_id
                    .map(str::to_string)
                    .or(configured_auth_method_id),
            )
            .await?,
        ))
    }

    async fn spawn(
        &self,
        current_dir: &Path,
        prompt: &str,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let harness = self.acp_harness(env).await?;
        let combined_prompt = self.append_prompt.combine_prompt(prompt);
        let command = self.build_command_builder()?.build_initial()?;
        harness
            .spawn_with_command(
                current_dir,
                combined_prompt,
                command,
                env,
                &self.cmd,
                self.approvals.clone(),
            )
            .await
    }

    async fn spawn_follow_up(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: &str,
        _reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let harness = self.acp_harness(env).await?;
        let combined_prompt = self.append_prompt.combine_prompt(prompt);
        let command = self.build_command_builder()?.build_follow_up(&[])?;
        harness
            .spawn_follow_up_with_command(
                current_dir,
                combined_prompt,
                session_id,
                command,
                env,
                &self.cmd,
                self.approvals.clone(),
            )
            .await
    }

    async fn spawn_structured(
        &self,
        current_dir: &Path,
        prompt: &ExecutorPrompt,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let harness = self.acp_harness(env).await?;
        let command = self.build_command_builder()?.build_initial()?;
        let mut prompt = prompt.clone();
        prompt.text = self.append_prompt.combine_prompt(&prompt.text);
        harness
            .spawn_structured_with_command(
                current_dir,
                prompt,
                command,
                env,
                &self.cmd,
                self.approvals.clone(),
            )
            .await
    }

    async fn spawn_follow_up_structured(
        &self,
        current_dir: &Path,
        prompt: &ExecutorPrompt,
        session_id: &str,
        _reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedChild, ExecutorError> {
        let harness = self.acp_harness(env).await?;
        let command = self.build_command_builder()?.build_follow_up(&[])?;
        let mut prompt = prompt.clone();
        prompt.text = self.append_prompt.combine_prompt(&prompt.text);
        harness
            .spawn_follow_up_structured_with_command(
                current_dir,
                prompt,
                session_id,
                command,
                env,
                &self.cmd,
                self.approvals.clone(),
            )
            .await
    }

    fn normalize_logs(&self, msg_store: Arc<MsgStore>, worktree_path: &Path) {
        super::acp::normalize_logs(msg_store, worktree_path);
    }

    fn default_mcp_config_path(&self) -> Option<PathBuf> {
        dirs::home_dir().map(|home| home.join(".omp").join("agent").join("mcp.json"))
    }

    fn get_availability_info(&self) -> AvailabilityInfo {
        if command_is_available(Self::BASE_COMMAND, &self.cmd)
            || (self.cmd.base_command_override.is_none()
                && Self::fallback_binary_in(dirs::home_dir().as_deref()).is_some())
        {
            AvailabilityInfo::InstallationFound
        } else {
            AvailabilityInfo::NotFound
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::executors::acp::{
        AcpAuthMethodInfo, AcpConfigChoice, AcpConfigOptionKind, AcpConfigOptionSnapshot,
        AcpConfigSource,
    };

    fn omp() -> Omp {
        Omp::default()
    }

    fn set_executable(path: &Path, executable: bool) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if executable { 0o755 } else { 0o644 };
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
                .expect("set permissions");
        }
        #[cfg(not(unix))]
        {
            let _ = (path, executable);
        }
    }

    #[test]
    fn command_builder_uses_omp_acp_mode_and_always_ask_by_default() {
        let mut executor = omp();
        executor.cmd.base_command_override = Some("omp".to_string());
        let (program, args) = executor
            .build_command_builder()
            .expect("build command")
            .build_initial()
            .expect("build initial")
            .into_parts_for_test();
        assert_eq!(program, "omp");
        assert_eq!(args, vec!["--mode=acp", "--approval-mode=always-ask"]);
    }

    #[test]
    fn command_builder_enforces_approval_flag_for_all_modes() {
        let mut executor = omp();
        executor.cmd.base_command_override = Some("omp".to_string());

        for mode in [AcpApprovalMode::Ask, AcpApprovalMode::AutoReject] {
            executor.acp = Some(AcpExecutionOptions {
                approval_mode: Some(mode),
                ..AcpExecutionOptions::default()
            });
            let (_, args) = executor
                .build_command_builder()
                .expect("build command")
                .build_initial()
                .expect("build initial")
                .into_parts_for_test();
            assert!(
                args.contains(&"--approval-mode=always-ask".to_string()),
                "mode {mode:?} must enforce --approval-mode=always-ask: {args:?}"
            );
            assert!(
                !args.contains(&"--auto-approve".to_string()),
                "mode {mode:?} must not pass --auto-approve: {args:?}"
            );
        }

        executor.acp = Some(AcpExecutionOptions {
            approval_mode: Some(AcpApprovalMode::AutoAllow),
            ..AcpExecutionOptions::default()
        });
        let (_, auto_args) = executor
            .build_command_builder()
            .expect("build auto command")
            .build_initial()
            .expect("build auto initial")
            .into_parts_for_test();
        assert!(auto_args.contains(&"--auto-approve".to_string()));
        assert!(!auto_args.contains(&"--approval-mode=always-ask".to_string()));
    }

    #[test]
    fn fallback_binary_checks_local_bin_and_bun_bin_and_requires_executable_on_unix() {
        let tmp = tempfile::tempdir().expect("tempdir");
        assert_eq!(Omp::fallback_binary_in(Some(tmp.path())), None);

        #[cfg(windows)]
        let binary_name = "omp.exe";
        #[cfg(not(windows))]
        let binary_name = "omp";

        let bun_bin = tmp.path().join(".bun").join("bin");
        std::fs::create_dir_all(&bun_bin).expect("bun bin dir");
        let bun_omp = bun_bin.join(binary_name);
        std::fs::write(&bun_omp, "#!/bin/sh\n").expect("bun omp");
        set_executable(&bun_omp, false);
        #[cfg(unix)]
        assert_eq!(
            Omp::fallback_binary_in(Some(tmp.path())),
            None,
            "non-executable fallback binary must be ignored on Unix"
        );

        set_executable(&bun_omp, true);
        assert_eq!(Omp::fallback_binary_in(Some(tmp.path())), Some(bun_omp));

        let local_bin = tmp.path().join(".local").join("bin");
        std::fs::create_dir_all(&local_bin).expect("local bin dir");
        let local_omp = local_bin.join(binary_name);
        std::fs::write(&local_omp, "#!/bin/sh\n").expect("local omp");
        set_executable(&local_omp, false);
        #[cfg(unix)]
        assert_ne!(
            Omp::fallback_binary_in(Some(tmp.path())),
            Some(local_omp.clone()),
            "non-executable .local/bin/omp must not shadow executable .bun/bin/omp"
        );

        set_executable(&local_omp, true);
        assert_eq!(Omp::fallback_binary_in(Some(tmp.path())), Some(local_omp));
    }

    #[test]
    fn fallback_binary_path_with_spaces_survives_command_splitting() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let spaced_home = tmp.path().join("my home dir");
        let local_bin = spaced_home.join(".local").join("bin");
        std::fs::create_dir_all(&local_bin).expect("local bin dir");

        #[cfg(windows)]
        let binary_name = "omp.exe";
        #[cfg(not(windows))]
        let binary_name = "omp";

        let spaced_omp = local_bin.join(binary_name);
        std::fs::write(&spaced_omp, "#!/bin/sh\nexit 0\n").expect("spaced omp");
        set_executable(&spaced_omp, true);

        let executor = omp();
        let base_command =
            executor.effective_base_command_with_availability(false, Some(&spaced_home));
        assert!(
            command_is_available(&base_command, &CmdOverrides::default()),
            "quoted fallback command must resolve as available: {base_command}"
        );

        let (program, args) = executor
            .build_command_builder_in(false, Some(&spaced_home))
            .expect("build command")
            .build_initial()
            .expect("build initial")
            .into_parts_for_test();
        assert_eq!(program, spaced_omp.to_string_lossy());
        assert_eq!(args, vec!["--mode=acp", "--approval-mode=always-ask"]);
    }

    #[test]
    fn auth_detection_ignores_empty_state_files_and_requires_configured_provider_or_env() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let empty_env = ExecutionEnv::new(Default::default(), false, String::new());
        assert!(!omp().is_authenticated_in(&empty_env, Some(tmp.path())));

        // Unauthenticated OMP startup creates non-empty agent.db, config.yml, and
        // empty models.yml files; none of these should count as authenticated.
        let default_dir = tmp.path().join(".omp").join("agent");
        std::fs::create_dir_all(&default_dir).expect("default omp agent dir");
        std::fs::write(default_dir.join("agent.db"), "sqlite-placeholder").expect("agent.db");
        std::fs::write(default_dir.join("config.yml"), "theme: dark\n").expect("config.yml");
        std::fs::write(default_dir.join("models.yml"), "providers: {}\n")
            .expect("empty models.yml");
        assert!(
            !omp().is_authenticated_in(&empty_env, Some(tmp.path())),
            "agent.db, config.yml, and empty providers: {{}} must not report authenticated"
        );

        std::fs::write(default_dir.join("models.yml"), "providers:\n  empty: {}\n")
            .expect("empty provider entry");
        assert!(
            !omp().is_authenticated_in(&empty_env, Some(tmp.path())),
            "provider entry without models/baseUrl/apiKey must not report authenticated"
        );

        let mut env_with_key = empty_env.clone();
        env_with_key.insert("ANTHROPIC_API_KEY", "test-key");
        assert!(omp().is_authenticated_in(&env_with_key, Some(tmp.path())));

        let custom_yml_dir = tmp.path().join("custom-yml");
        std::fs::create_dir_all(&custom_yml_dir).expect("custom yml dir");
        std::fs::write(
            custom_yml_dir.join("models.yml"),
            "providers:\n  omlx:\n    baseUrl: http://127.0.0.1:8000/v1\n    models:\n      - id: local-model\n",
        )
        .expect("configured models.yml");
        let mut env_with_yml = empty_env.clone();
        env_with_yml.insert(
            "PI_CODING_AGENT_DIR",
            custom_yml_dir.to_string_lossy().as_ref(),
        );
        assert!(omp().is_authenticated_in(&env_with_yml, Some(tmp.path())));

        let custom_json_dir = tmp.path().join("custom-json");
        std::fs::create_dir_all(&custom_json_dir).expect("custom json dir");
        std::fs::write(
            custom_json_dir.join("models.json"),
            r#"{"providers":{"local":{"baseUrl":"http://127.0.0.1:11434/v1"}}}"#,
        )
        .expect("configured models.json");
        let mut env_with_json = empty_env.clone();
        env_with_json.insert(
            "PI_CODING_AGENT_DIR",
            custom_json_dir.to_string_lossy().as_ref(),
        );
        assert!(omp().is_authenticated_in(&env_with_json, Some(tmp.path())));
    }

    #[test]
    fn interpret_acp_probe_distinguishes_unauthenticated_from_discovered_models() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let empty_env = ExecutionEnv::new(Default::default(), false, String::new());
        let base_probe = AcpCapabilityProbe {
            protocol_version: "1".to_string(),
            agent_name: Some("omp".to_string()),
            agent_version: Some("19.4.4".to_string()),
            auth_methods: vec![AcpAuthMethodInfo {
                id: "agent".to_string(),
                name: "Use existing local credentials".to_string(),
                description: None,
            }],
            supports_session_list: true,
            supports_session_resume: true,
            supports_session_load: true,
            supports_session_close: true,
            supports_session_delete: false,
            supports_additional_directories: false,
            agent_capabilities: serde_json::json!({}),
            config_source: AcpConfigSource::Stable,
            config_options: Vec::new(),
        };

        let unauth = omp().interpret_acp_probe_in(&base_probe, &empty_env, Some(tmp.path()));
        assert_eq!(unauth.auth_state, Some(AcpProbeAuthState::Unauthenticated));

        let mut probe_with_models = base_probe.clone();
        probe_with_models
            .config_options
            .push(AcpConfigOptionSnapshot {
                id: "model".to_string(),
                name: "Model".to_string(),
                description: None,
                category: Some("model".to_string()),
                kind: AcpConfigOptionKind::Select {
                    current_value: "anthropic/claude-sonnet-4-6".to_string(),
                    options: vec![AcpConfigChoice {
                        value: "anthropic/claude-sonnet-4-6".to_string(),
                        name: "Claude Sonnet 4.6".to_string(),
                        description: None,
                    }],
                },
            });
        let auth_via_models =
            omp().interpret_acp_probe_in(&probe_with_models, &empty_env, Some(tmp.path()));
        assert_eq!(
            auth_via_models.auth_state,
            Some(AcpProbeAuthState::Authenticated)
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn offline_omp_acp_enforces_ask_auto_reject_and_auto_allow_approvals() {
        use std::time::Duration;

        use tokio::io::{AsyncBufReadExt, BufReader};
        use tokio_util::sync::CancellationToken;
        use workspace_utils::approvals::ApprovalStatus;

        use crate::{
            approvals::ExecutorApprovalError,
            env::RepoContext,
            executors::{
                ExecutorExitResult,
                acp::{AcpEvent, events::AcpRuntimeEvent},
            },
        };

        struct RecordingApprovalService {
            decision: ApprovalStatus,
            calls: Arc<AtomicUsize>,
        }

        #[async_trait]
        impl ExecutorApprovalService for RecordingApprovalService {
            async fn request_tool_approval(
                &self,
                _tool_name: &str,
                _tool_input: serde_json::Value,
                _tool_call_id: &str,
                _cancel: CancellationToken,
            ) -> Result<ApprovalStatus, ExecutorApprovalError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Ok(self.decision.clone())
            }
        }

        let script = r#"#!/usr/bin/env python3
import json, os, sys

argv_log = os.environ["OMP_TEST_ARGV_LOG"]
perm_log = os.environ["OMP_TEST_PERM_LOG"]
with open(argv_log, "w", encoding="utf-8") as f:
    json.dump(sys.argv[1:], f)

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

pending = None
for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    if pending is not None and msg.get("id") == pending["perm_id"] and "result" in msg:
        outcome = msg["result"].get("outcome", {})
        with open(perm_log, "w", encoding="utf-8") as f:
            json.dump(outcome, f)
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": pending["sid"],
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "done"},
                },
            },
        })
        send({"jsonrpc": "2.0", "id": pending["prompt_id"], "result": {"stopReason": "end_turn"}})
        pending = None
        continue

    req_id = msg.get("id")
    method = msg.get("method")
    params = msg.get("params") or {}
    if method == "initialize":
        send({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": 1,
                "agentInfo": {"name": "omp-fake", "version": "0.0.1"},
                "authMethods": [],
                "agentCapabilities": {"loadSession": True},
            },
        })
    elif method == "session/new":
        send({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {"sessionId": "omp-test-session", "configOptions": []},
        })
    elif method == "session/prompt":
        sid = params.get("sessionId", "omp-test-session")
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": sid,
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc-1",
                    "title": "bash",
                    "kind": "execute",
                    "status": "pending",
                },
            },
        })
        perm_id = 9001
        send({
            "jsonrpc": "2.0",
            "id": perm_id,
            "method": "session/request_permission",
            "params": {
                "sessionId": sid,
                "toolCall": {"toolCallId": "tc-1", "title": "bash"},
                "options": [
                    {"optionId": "allow-once", "name": "Allow once", "kind": "allow_once"},
                    {"optionId": "reject-once", "name": "Reject once", "kind": "reject_once"},
                ],
            },
        })
        pending = {"perm_id": perm_id, "prompt_id": req_id, "sid": sid}
"#;

        let cases = [
            (
                AcpApprovalMode::Ask,
                Some(ApprovalStatus::Approved),
                "--approval-mode=always-ask",
                1usize,
                "allow-once",
            ),
            (
                AcpApprovalMode::Ask,
                Some(ApprovalStatus::Denied { reason: None }),
                "--approval-mode=always-ask",
                1usize,
                "reject-once",
            ),
            (
                AcpApprovalMode::AutoReject,
                Some(ApprovalStatus::Approved),
                "--approval-mode=always-ask",
                0usize,
                "reject-once",
            ),
            (
                AcpApprovalMode::AutoAllow,
                Some(ApprovalStatus::Denied { reason: None }),
                "--auto-approve",
                0usize,
                "allow-once",
            ),
        ];

        for (mode, service_decision, expected_flag, expected_service_calls, expected_option) in
            cases
        {
            let tmp = tempfile::tempdir().expect("tempdir");
            let fake_omp = tmp.path().join("fake_omp.py");
            std::fs::write(&fake_omp, script).expect("write fake omp");
            set_executable(&fake_omp, true);

            let argv_log = tmp.path().join("argv.json");
            let perm_log = tmp.path().join("perm.json");
            let calls = Arc::new(AtomicUsize::new(0));

            let mut executor = omp();
            executor.cmd.base_command_override = Some(Omp::quote_executable_path(&fake_omp));
            executor.acp = Some(AcpExecutionOptions {
                approval_mode: Some(mode),
                ..AcpExecutionOptions::default()
            });
            if let Some(decision) = service_decision {
                executor.use_approvals(Arc::new(RecordingApprovalService {
                    decision,
                    calls: Arc::clone(&calls),
                }));
            }

            let mut env = ExecutionEnv::new(
                RepoContext::new(tmp.path().to_path_buf(), Vec::new()),
                false,
                String::new(),
            );
            env.insert("OMP_TEST_ARGV_LOG", argv_log.to_string_lossy().as_ref());
            env.insert("OMP_TEST_PERM_LOG", perm_log.to_string_lossy().as_ref());

            let context =
                McpRunContext::new(tmp.path(), uuid::Uuid::new_v4(), uuid::Uuid::new_v4())
                    .expect("mcp run context");
            let _prepared = executor
                .prepare_mcp_for_run(&MemberMcpConfig::default(), &context, &mut env)
                .await
                .expect("prepare mcp");

            let mut spawned = executor
                .spawn(tmp.path(), "run bash", &env)
                .await
                .expect("spawn fake omp");
            let stdout = spawned.take_stdout().expect("stdout");
            let mut lines = BufReader::new(stdout).lines();
            let mut saw_done = false;
            while let Some(line) = tokio::time::timeout(Duration::from_secs(15), lines.next_line())
                .await
                .expect("read timeout")
                .expect("read line")
            {
                let event = serde_json::from_str::<AcpRuntimeEvent>(&line)
                    .expect("parse ACP event")
                    .payload;
                if matches!(event, AcpEvent::Done(_)) {
                    saw_done = true;
                    break;
                }
            }
            assert!(saw_done, "expected Done event for {mode:?}");

            let exit = tokio::time::timeout(
                Duration::from_secs(15),
                spawned.exit_signal.take().expect("exit signal"),
            )
            .await
            .expect("exit timeout")
            .expect("exit recv");
            assert!(matches!(exit, ExecutorExitResult::Success), "exit {exit:?}");

            let argv: Vec<String> =
                serde_json::from_str(&std::fs::read_to_string(&argv_log).expect("read argv log"))
                    .expect("parse argv");
            assert!(
                argv.contains(&expected_flag.to_string()),
                "mode {mode:?} expected flag {expected_flag} in {argv:?}"
            );
            assert_eq!(
                calls.load(Ordering::SeqCst),
                expected_service_calls,
                "mode {mode:?} approval service call count"
            );

            let outcome: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&perm_log).expect("read perm log"))
                    .expect("parse perm outcome");
            assert_eq!(
                outcome.get("optionId").and_then(serde_json::Value::as_str),
                Some(expected_option),
                "mode {mode:?} permission outcome: {outcome}"
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires a locally installed omp CLI"]
    async fn live_omp_acp_probe_discovers_capabilities_and_models() {
        let executor = omp();
        assert!(matches!(
            executor.get_availability_info(),
            AvailabilityInfo::InstallationFound | AvailabilityInfo::LoginDetected { .. }
        ));
        let tmp = tempfile::tempdir().expect("tempdir");
        let env = ExecutionEnv::new(Default::default(), false, String::new());
        let probe = executor
            .probe_acp(tmp.path(), &env, None)
            .await
            .expect("probe_acp succeeded")
            .expect("omp returns an ACP probe");
        let interpretation = executor.interpret_acp_probe(&probe);
        assert!(
            probe.supports_session_load,
            "omp should advertise loadSession"
        );
        assert!(
            interpretation
                .models
                .as_ref()
                .is_some_and(|models| !models.is_empty()),
            "omp should advertise at least one model via ACP configOptions: {probe:?}"
        );
        assert_eq!(
            interpretation.auth_state,
            Some(AcpProbeAuthState::Authenticated)
        );
    }
}
